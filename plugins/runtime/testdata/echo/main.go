package main

import (
	"io"
	"log"
	"net/http"

	"aether.local/provider-plugins/sdk"
)

func main() {
	mux := http.NewServeMux()
	mux.HandleFunc("POST /v1/proxy/openai:responses", func(w http.ResponseWriter, r *http.Request) {
		io.Copy(w, r.Body)
	})
	log.Fatal(sdk.Serve(mux))
}
