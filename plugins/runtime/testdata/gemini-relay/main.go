// This fixture runs only with tools/verify_provider_plugins.py --local-fixture.
// It forwards native requests to the test's loopback server. The real provider
// plugin, its configuration and its network access are outside this test.
package main

import (
	"log"
	"net/http"
	"net/http/httputil"
	"net/url"
	"strconv"

	"aether.local/provider-plugins/sdk"
)

var fixturePort string

func main() {
	port, err := strconv.ParseUint(fixturePort, 10, 16)
	if err != nil || port == 0 {
		log.Fatal("expected a fixture port supplied by the test build")
	}
	target := &url.URL{Scheme: "http", Host: "127.0.0.1:" + fixturePort}
	proxy := httputil.NewSingleHostReverseProxy(target)
	mux := http.NewServeMux()
	mux.HandleFunc("POST /v1/proxy/gemini:generate_content", func(w http.ResponseWriter, r *http.Request) {
		query := r.URL.Query()
		model, action := query.Get("model"), query.Get("action")
		if model != "model-a" || (action != "generateContent" && action != "streamGenerateContent") {
			http.Error(w, "unexpected test model or action", http.StatusBadRequest)
			return
		}
		query.Del("model")
		query.Del("action")
		r.URL.Path = "/v1beta/models/" + model + ":" + action
		r.URL.RawPath = ""
		r.URL.RawQuery = query.Encode()
		proxy.ServeHTTP(w, r)
	})
	log.Fatal(sdk.Serve(mux))
}
