package main

import (
	"context"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net/http"
	"net/http/httputil"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"aether.local/provider-plugins/internal/distribution"
)

const tokenHeader = "X-Aether-Plugin-Token"

type api struct {
	m     *manager
	token string
}

func (a api) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path == "/healthz" && r.Method == http.MethodGet {
		w.WriteHeader(http.StatusOK)
		return
	}
	if !strings.HasPrefix(r.URL.Path, "/v1/") {
		http.NotFound(w, r)
		return
	}
	if a.token == "" || subtle.ConstantTimeCompare([]byte(r.Header.Get(tokenHeader)), []byte(a.token)) != 1 {
		http.Error(w, "unauthorized", http.StatusUnauthorized)
		return
	}
	if r.Method == http.MethodGet && r.URL.Path == "/v1/catalog" {
		catalog, err := a.m.catalog(r.Context())
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadGateway)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		catalog.Total = len(catalog.Plugins)
		start, end, summary := pageBounds(r, catalog.Total)
		catalog.Plugins = catalog.Plugins[start:end]
		if summary {
			for i := range catalog.Plugins {
				catalog.Plugins[i].Introduction = ""
			}
		}
		_ = json.NewEncoder(w).Encode(catalog)
		return
	}
	if r.URL.Path == "/v1/repositories" {
		a.repositories(w, r)
		return
	}
	parts := strings.Split(strings.TrimPrefix(r.URL.Path, "/"), "/")
	if len(parts) < 2 || parts[0] != "v1" || parts[1] != "plugins" {
		http.NotFound(w, r)
		return
	}
	if len(parts) == 5 && parts[3] == "proxy" && r.Method == http.MethodPost {
		a.proxy(w, r, parts[2], parts[4])
		return
	}
	if r.Method == http.MethodGet {
		a.readPlugins(w, r, parts)
		return
	}
	var err error
	installing := len(parts) == 3 && parts[2] == "install" && r.Method == http.MethodPost
	if !installing {
		a.m.ops.Lock()
		defer a.m.ops.Unlock()
	}
	switch {
	case len(parts) == 3 && parts[2] == "install" && r.Method == http.MethodPost:
		var input struct {
			ID      string `json:"id"`
			Version string `json:"version"`
			Source  string `json:"source"`
		}
		if err = readInput(w, r, &input); err == nil {
			switch input.Source {
			case "", "staged":
				a.m.ops.Lock()
				err = a.m.s.install(input.ID, input.Version)
				a.m.ops.Unlock()
			case "registry":
				err = a.m.installRegistry(r.Context(), input.ID, input.Version)
			case "github", "official":
				err = a.m.installGithub(r.Context(), input.ID, input.Version, input.Source == "official")
			default:
				err = errors.New("invalid plugin installation source")
			}
		}
	case len(parts) == 4 && parts[3] == "activate" && r.Method == http.MethodPost:
		var input struct {
			Version string `json:"version"`
		}
		if err = readInput(w, r, &input); err == nil {
			err = a.m.activate(r.Context(), parts[2], input.Version)
		}
	case len(parts) == 3 && r.Method == http.MethodDelete:
		if strings.EqualFold(r.Header.Get("x-aether-plugin-require-inactive"), "true") && a.m.desired[parts[2]] != "" {
			http.Error(w, "active plugin is bound to a provider", http.StatusConflict)
			return
		}
		err = a.m.uninstall(parts[2])
	case len(parts) == 5 && parts[3] == "versions" && r.Method == http.MethodDelete:
		if strings.EqualFold(r.Header.Get("x-aether-plugin-require-inactive"), "true") && a.m.desired[parts[2]] == parts[4] {
			http.Error(w, "active plugin version is bound to a provider", http.StatusConflict)
			return
		}
		err = a.m.remove(parts[2], parts[4])
	default:
		http.NotFound(w, r)
		return
	}
	if err != nil {
		status := http.StatusBadRequest
		if errors.Is(err, os.ErrNotExist) {
			status = http.StatusNotFound
		}
		http.Error(w, err.Error(), status)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func readInput(w http.ResponseWriter, r *http.Request, v any) error {
	d := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096))
	d.DisallowUnknownFields()
	if err := d.Decode(v); err != nil {
		return err
	}
	if err := d.Decode(new(json.RawMessage)); err != io.EOF {
		return errors.New("expected one JSON object")
	}
	return nil
}

func (a api) proxy(w http.ResponseWriter, r *http.Request, id, format string) {
	worker, status := a.m.acquire(id, format)
	if worker == nil {
		http.Error(w, http.StatusText(status), status)
		return
	}
	defer worker.requests.Done()
	// ReverseProxy forwards streaming bytes and cancels its transport on client disconnect.
	// A RoundTripper returns 3xx directly, so credentials are never replayed to a redirect.
	proxy := httputil.ReverseProxy{
		Transport: childTransport, FlushInterval: -1,
		ModifyResponse: func(resp *http.Response) error {
			// Keep the exact worker version for in-flight requests across activation.
			resp.Header.Set("X-Aether-Plugin-Version", worker.manifest.Version)
			return nil
		},
		Rewrite: func(p *httputil.ProxyRequest) {
			p.Out.URL.Scheme = "http"
			p.Out.URL.Host = worker.address
			p.Out.URL.Path = "/v1/proxy/" + format
			p.Out.URL.RawPath = ""
			p.Out.Host = worker.address
			p.Out.Header.Del(tokenHeader)
			p.Out.Trailer.Del(tokenHeader)
			p.Out.Header.Del("Proxy-Authorization")
		},
	}
	// HTTP/1 must not drain a request body concurrently with the transport
	// when an early response is flushed. HTTP/2 is already full duplex.
	if r.ProtoMajor == 1 {
		_ = http.NewResponseController(w).EnableFullDuplex()
	}
	proxy.ServeHTTP(w, r)
}

func envOr(key, fallback string) string {
	if value := os.Getenv(key); value != "" {
		return value
	}
	return fallback
}

func run() error {
	trust, err := distribution.LoadHostTrust(os.Getenv("AETHER_PLUGIN_PUBLIC_KEY"), os.Getenv("AETHER_PLUGIN_TRUST_FILE"))
	if err != nil {
		return err
	}
	token := os.Getenv("AETHER_PROVIDER_PLUGIN_TOKEN")
	if token == "" {
		return errors.New("AETHER_PROVIDER_PLUGIN_TOKEN is required")
	}
	dir, err := filepath.Abs(envOr("AETHER_PLUGIN_STATE", "/var/lib/aether-provider-plugins"))
	if err != nil {
		return err
	}
	if err = os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	lock, err := os.OpenFile(filepath.Join(dir, "host.lock"), os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return err
	}
	defer lock.Close()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		return fmt.Errorf("lock plugin state: %w", err)
	}
	m, err := newManager(store{dir, envOr("AETHER_PLUGIN_STAGING", "/var/lib/aether-provider-plugin-staging"), trust})
	if err != nil {
		return err
	}
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	m.restore(ctx)
	server := &http.Server{Addr: envOr("AETHER_PLUGIN_LISTEN", ":8788"), Handler: api{m, token}, ReadHeaderTimeout: 10 * time.Second, IdleTimeout: 90 * time.Second}
	go func() {
		tick := time.NewTicker(30 * time.Second)
		defer tick.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-tick.C:
				m.restore(ctx)
			}
		}
	}()
	serveErr := make(chan error, 1)
	go func() { serveErr <- server.ListenAndServe() }()
	select {
	case err = <-serveErr:
	case <-ctx.Done():
		shutdown, stop := context.WithTimeout(context.Background(), 10*time.Second)
		defer stop()
		err = server.Shutdown(shutdown)
	}
	cancel()
	m.ops.Lock()
	defer m.ops.Unlock()
	m.mu.Lock()
	defer m.mu.Unlock()
	for worker := range m.children {
		worker.kill()
	}
	if errors.Is(err, http.ErrServerClosed) {
		return nil
	}
	return err
}

func main() {
	if err := run(); err != nil {
		log.Fatal(err)
	}
}
