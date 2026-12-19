package main

import (
	"fmt"
	"net"
	"net/http"
	"os"
	"testing"
)

// The console verifier launches this test alone as a subprocess. Exercise the
// real host, including its on-disk repository registration, without contacting
// GitHub. Only the descriptor is simulated. No fixture is linked into the host.
func TestConsoleFixtureHost(t *testing.T) {
	if os.Getenv("AETHER_TEST_CONSOLE_HOST") != "1" {
		t.Skip("started by tools/verify_console_services.py")
	}
	addr, port, err := net.SplitHostPort(os.Getenv("AETHER_PLUGIN_LISTEN"))
	if err != nil || addr != "127.0.0.1" || port == "" || os.Getenv("AETHER_PLUGIN_STATE") == "" {
		t.Fatal("expected isolated console host settings")
	}
	original := http.DefaultTransport
	t.Cleanup(func() { http.DefaultTransport = original })
	http.DefaultTransport = handlerTransport(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodGet && r.URL.Host == "api.github.com" &&
			r.URL.Path == "/repos/console-fixture/example/contents/aether-plugin.toml" {
			fmt.Fprintf(w, `id = "example"
name = "Local example"
repository = "https://github.com/console-fixture/example"
formats = ["openai:chat"]
public_key = %q
`, os.Getenv("AETHER_PLUGIN_PUBLIC_KEY"))
			return
		}
		http.Error(w, "offline catalog", http.StatusServiceUnavailable)
	})
	if err := run(); err != nil {
		t.Fatal(err)
	}
}
