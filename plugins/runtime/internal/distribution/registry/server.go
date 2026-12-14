// Package registry serves an immutable, platform-specific directory of signed plugin releases.
package registry

import (
	"crypto/subtle"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"strings"

	"aether.local/provider-plugins/internal/distribution"
)

type registry struct {
	dir, token string
	trust      distribution.Trust
}

func New(dir, token string, trust distribution.Trust) http.Handler {
	return registry{dir, token, trust}
}

func (s registry) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.Method == "GET" && r.URL.Path == "/healthz" {
		return
	}
	if r.Method == "GET" && r.URL.Path == "/v1/catalog" {
		s.catalog(w, r.URL.Query().Get("os"), r.URL.Query().Get("arch"))
		return
	}
	path := strings.Split(strings.TrimPrefix(r.URL.Path, "/"), "/")
	if len(path) != 6 || path[0] != "v1" || path[1] != "packages" || !distribution.ValidPackage(path[2], path[3]) || !distribution.ValidPlatform(path[4], path[5]) {
		http.NotFound(w, r)
		return
	}
	id, ver, osName, arch := path[2], path[3], path[4], path[5]
	dir := filepath.Join(s.dir, osName, arch, id, ver)
	switch r.Method {
	case http.MethodGet, http.MethodHead:
		w.Header().Set("Content-Type", "application/zip")
		http.ServeFile(w, r, filepath.Join(dir, "package.zip"))
	case http.MethodPut:
		if s.token == "" || subtle.ConstantTimeCompare([]byte(r.Header.Get("Authorization")), []byte("Bearer "+s.token)) != 1 {
			http.Error(w, "unauthorized", http.StatusUnauthorized)
			return
		}
		s.publish(w, r, dir, id, ver, osName, arch)
	default:
		http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
	}
}

func (s registry) catalog(w http.ResponseWriter, osName, arch string) {
	if !distribution.ValidPlatform(osName, arch) {
		http.Error(w, "valid os and arch are required", 400)
		return
	}
	result := distribution.Catalog{Plugins: []distribution.Manifest{}}
	dir := filepath.Join(s.dir, osName, arch)
	ids, err := os.ReadDir(dir)
	if err != nil && !os.IsNotExist(err) {
		http.Error(w, "cannot read catalog", 500)
		return
	}
	for _, id := range ids {
		if !id.IsDir() || !distribution.ValidID.MatchString(id.Name()) {
			continue
		}
		versions, err := os.ReadDir(filepath.Join(dir, id.Name()))
		if err != nil {
			http.Error(w, "cannot read catalog versions", 500)
			return
		}
		for _, ver := range versions {
			if !ver.IsDir() || !distribution.ValidVersion.MatchString(ver.Name()) {
				continue
			}
			raw, err := os.ReadFile(filepath.Join(dir, id.Name(), ver.Name(), "release.json"))
			var release distribution.Manifest
			if err != nil || json.Unmarshal(raw, &release) != nil {
				http.Error(w, "cannot read catalog metadata", 500)
				return
			}
			result.Plugins = append(result.Plugins, release)
		}
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(result)
}

func (s registry) publish(w http.ResponseWriter, r *http.Request, dir, id, ver, osName, arch string) {
	parent := filepath.Dir(dir)
	if err := os.MkdirAll(parent, 0700); err != nil {
		http.Error(w, "cannot create registry directory", 500)
		return
	}
	tmp, err := os.MkdirTemp(parent, ".publish-")
	if err != nil {
		http.Error(w, "cannot stage upload", 500)
		return
	}
	defer os.RemoveAll(tmp)
	file, err := os.OpenFile(filepath.Join(tmp, "package.zip"), os.O_CREATE|os.O_EXCL|os.O_RDWR, 0600)
	if err != nil {
		http.Error(w, "cannot stage upload", 500)
		return
	}
	defer file.Close()
	body := http.MaxBytesReader(w, r.Body, distribution.MaxArchive)
	if _, err = io.Copy(file, body); err != nil {
		var tooLarge *http.MaxBytesError
		if errors.As(err, &tooLarge) {
			http.Error(w, "archive exceeds permitted size", 413)
		} else {
			http.Error(w, "incomplete upload", 400)
		}
		return
	}
	m, err := distribution.Extract(file, "", id, ver, osName, arch, s.trust.Key(id))
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	raw, _ := json.Marshal(m)
	if err = os.WriteFile(filepath.Join(tmp, "release.json"), raw, 0600); err != nil {
		http.Error(w, "cannot save release metadata", 500)
		return
	}
	// A complete immutable release becomes visible in one rename, including on concurrent publication.
	if err = os.Rename(tmp, dir); err != nil {
		data, readErr := os.ReadFile(filepath.Join(dir, "release.json"))
		var existing distribution.Manifest
		if readErr != nil || json.Unmarshal(data, &existing) != nil {
			http.Error(w, "cannot publish release", 500)
			return
		}
		if !reflect.DeepEqual(m, existing) {
			http.Error(w, "release already exists with different metadata or digest", 409)
			return
		}
		w.WriteHeader(http.StatusNoContent)
		return
	}
	w.WriteHeader(http.StatusCreated)
}
