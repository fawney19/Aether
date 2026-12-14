package plugins_test

import (
	"bytes"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// Exercise the packager, host, and SDK using an independently launched fixture.
func TestInstallSignedNativePlugin(t *testing.T) {
	dir := t.TempDir()
	run := func(command string, args ...string) string {
		t.Helper()
		data, err := exec.Command(command, args...).CombinedOutput()
		if err != nil {
			t.Fatalf("%s failed: %v: %s", filepath.Base(command), err, data)
		}
		return strings.TrimSpace(string(data))
	}
	host := filepath.Join(dir, "host")
	bundler := filepath.Join(dir, "pack")
	plugin := filepath.Join(dir, "echo")
	run("go", "build", "-o", host, "./host")
	run("go", "build", "-o", bundler, "./cmd/plugin-bundle")
	run("go", "build", "-o", plugin, "./testdata/echo")
	key := filepath.Join(dir, "key")
	staging := filepath.Join(dir, "staging")
	publicKey := run(bundler, "keygen", key)
	run(bundler, "pack", "-id", "echo", "-version", "1.0.0", "-formats", "openai:responses",
		"-bin", plugin, "-key", key, "-staging", staging)
	socket, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	addr := socket.Addr().String()
	socket.Close()
	cmd := exec.Command(host)
	cmd.Env = []string{
		"AETHER_PLUGIN_STATE=" + filepath.Join(dir, "state"),
		"AETHER_PLUGIN_STAGING=" + staging, "AETHER_PLUGIN_PUBLIC_KEY=" + publicKey,
		"AETHER_PROVIDER_PLUGIN_TOKEN=test-host", "AETHER_PLUGIN_LISTEN=" + addr,
	}
	var log bytes.Buffer
	cmd.Stderr = &log
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		cmd.Process.Signal(os.Interrupt)
		if err := cmd.Wait(); err != nil {
			t.Errorf("host: %v: %s", err, log.String())
		}
	})
	client := &http.Client{Timeout: 15 * time.Second}
	base := "http://" + addr
	deadline := time.Now().Add(5 * time.Second)
	for {
		resp, err := client.Get(base + "/healthz")
		if err == nil {
			resp.Body.Close()
			if resp.StatusCode == 200 {
				break
			}
		}
		if time.Now().After(deadline) {
			t.Fatal("host did not become ready")
		}
		time.Sleep(20 * time.Millisecond)
	}
	post := func(path, body string, want int) string {
		t.Helper()
		req, err := http.NewRequest(http.MethodPost, base+path, strings.NewReader(body))
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("X-Aether-Plugin-Token", "test-host")
		resp, err := client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer resp.Body.Close()
		data, err := io.ReadAll(resp.Body)
		if err != nil || resp.StatusCode != want {
			t.Fatalf("%s: status %d, body %q, err %v", path, resp.StatusCode, data, err)
		}
		return string(data)
	}
	post("/v1/plugins/install", `{"id":"echo","version":"1.0.0"}`, 204)
	post("/v1/plugins/echo/activate", `{"version":"1.0.0"}`, 204)
	const body = `{"input":"hello"}`
	if got := post("/v1/plugins/echo/proxy/openai:responses", body, 200); got != body {
		t.Fatalf("echo plugin returned %q, want %q", got, body)
	}
}
