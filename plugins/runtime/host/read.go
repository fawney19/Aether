package main

import (
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"strconv"
)

func pageBounds(r *http.Request, total int) (int, int, bool) {
	q := r.URL.Query()
	summary := q.Get("summary") == "true"
	if !summary && !q.Has("limit") && !q.Has("offset") {
		return 0, total, false
	}
	offset, _ := strconv.Atoi(q.Get("offset"))
	limit, _ := strconv.Atoi(q.Get("limit"))
	if limit < 1 || limit > 100 {
		limit = 100
	}
	offset = max(0, min(total, offset))
	return offset, offset + min(total-offset, limit), summary
}

func (m *manager) activeVersions() map[string]string {
	versions := map[string]string{}
	m.mu.RLock()
	defer m.mu.RUnlock()
	for id, worker := range m.running {
		select {
		case <-worker.exited:
		default:
			versions[id] = worker.manifest.Version
		}
	}
	return versions
}

type installedPage struct {
	Plugins []pluginInfo `json:"plugins"`
	Total   int          `json:"total"`
}

func (m *manager) installedPage(r *http.Request) (installedPage, error) {
	m.ops.Lock()
	defer m.ops.Unlock()
	offset, end, summary := pageBounds(r, int(^uint(0)>>1))
	return m.s.page(m.activeVersions(), offset, end, summary)
}

func (m *manager) capabilities(id, version string) (installedPage, error) {
	m.ops.Lock()
	defer m.ops.Unlock()
	active := m.activeVersions()[id]
	if version == "" {
		version = active
	}
	page := installedPage{Plugins: []pluginInfo{}}
	if version == "" {
		return page, nil
	}
	info, receipt, err := m.s.installedManifest(id, version)
	if errors.Is(err, os.ErrNotExist) {
		return page, nil
	}
	if err != nil {
		return page, err
	}
	v := installedVersion(info, receipt)
	v.Introduction, v.Description, v.Name, v.Author = "", "", "", ""
	page.Plugins = append(page.Plugins, pluginInfo{ID: id, ActiveVersion: active, Versions: []versionInfo{v}})
	page.Total = 1
	return page, nil
}

func (a api) readPlugins(w http.ResponseWriter, r *http.Request, parts []string) {
	var data any
	var err error
	q := r.URL.Query()
	switch {
	case len(parts) == 2:
		var page installedPage
		page, err = a.m.installedPage(r)
		data = page
		if !q.Has("limit") && !q.Has("offset") && q.Get("summary") != "true" {
			data = map[string][]pluginInfo{"plugins": page.Plugins}
		}
	case len(parts) == 4 && parts[3] == "capabilities" && validID.MatchString(parts[2]) && (q.Get("version") == "" || validVersion.MatchString(q.Get("version"))):
		data, err = a.m.capabilities(parts[2], q.Get("version"))
	case len(parts) == 5 && parts[3] == "versions" && validID.MatchString(parts[2]) && validVersion.MatchString(parts[4]):
		source := q.Get("source")
		if source == "" {
			a.m.ops.Lock()
			var signed manifest
			var receipt *officialReceipt
			signed, receipt, err = a.m.s.installedManifest(parts[2], parts[4])
			a.m.ops.Unlock()
			if err == nil {
				data = installedVersion(signed, receipt)
			}
		} else {
			data, err = a.m.releaseDetails(r.Context(), parts[2], parts[4], source)
		}
	default:
		http.NotFound(w, r)
		return
	}
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			http.NotFound(w, r)
		} else {
			http.Error(w, err.Error(), http.StatusBadGateway)
		}
		return
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(data)
}
