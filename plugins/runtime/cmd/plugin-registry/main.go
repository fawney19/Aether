package main

import (
	"log"
	"net/http"
	"os"
	"time"

	"aether.local/provider-plugins/internal/distribution"
	"aether.local/provider-plugins/internal/distribution/registry"
)

func main() {
	trust, err := distribution.LoadTrust(os.Getenv("AETHER_PLUGIN_PUBLIC_KEY"), os.Getenv("AETHER_PLUGIN_TRUST_FILE"))
	if err != nil {
		log.Fatal(err)
	}
	token := os.Getenv("AETHER_PLUGIN_REGISTRY_PUBLISH_TOKEN")
	if token == "" {
		log.Fatal("set AETHER_PLUGIN_REGISTRY_PUBLISH_TOKEN")
	}
	dir := os.Getenv("AETHER_PLUGIN_REGISTRY_DIR")
	if dir == "" {
		dir = "/var/lib/aether-plugin-registry"
	}
	if err = os.MkdirAll(dir, 0700); err != nil {
		log.Fatal(err)
	}
	addr := os.Getenv("AETHER_PLUGIN_REGISTRY_LISTEN")
	if addr == "" {
		addr = ":8789"
	}
	server := &http.Server{Addr: addr, Handler: registry.New(dir, token, trust), ReadHeaderTimeout: 10 * time.Second, ReadTimeout: 5 * time.Minute, IdleTimeout: 90 * time.Second}
	log.Fatal(server.ListenAndServe())
}
