// Package sdk serves a provider plugin on the listener inherited from the host.
package sdk

import (
	"errors"
	"net"
	"net/http"
	"os"
	"time"
)

// Serve registers readiness and starts the already-bound plugin listener.
// The supplied handler receives POST /v1/proxy/{native-format}.
func Serve(proxy http.Handler) error {
	if os.Getenv("AETHER_PLUGIN_LISTEN_FD") != "3" {
		return errors.New("plugin must be started by the Aether provider plugin host")
	}
	f := os.NewFile(3, "plugin-listener")
	listener, err := net.FileListener(f)
	f.Close()
	if err != nil {
		return err
	}
	mux := http.NewServeMux()
	mux.HandleFunc("/healthz", func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusOK)
	})
	mux.HandleFunc("POST /v1/proxy/", func(w http.ResponseWriter, r *http.Request) {
		if r.ProtoMajor == 1 {
			_ = http.NewResponseController(w).EnableFullDuplex()
		}
		proxy.ServeHTTP(w, r)
	})
	server := http.Server{Handler: mux, ReadHeaderTimeout: 10 * time.Second}
	return server.Serve(listener)
}
