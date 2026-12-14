package main

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"time"

	"aether.local/provider-plugins/internal/distribution"
)

var repoPattern = regexp.MustCompile(`^https://github\.com/([a-zA-Z0-9][a-zA-Z0-9-]{0,38})/([a-zA-Z0-9_-][a-zA-Z0-9._-]{0,99})$`)

type repository struct {
	Auth         *distribution.Auth     `json:"auth,omitempty" toml:"auth"`
	Capabilities *distribution.Features `json:"capabilities,omitempty" toml:"capabilities"`
	distribution.Integration
	URL          string   `json:"url" toml:"repository"`
	ID           string   `json:"id" toml:"id"`
	Name         string   `json:"name,omitempty" toml:"name"`
	Description  string   `json:"description,omitempty" toml:"description"`
	Introduction string   `json:"introduction,omitempty" toml:"introduction"`
	Author       string   `json:"author,omitempty" toml:"author"`
	Formats      []string `json:"formats" toml:"formats"`
	PublicKey    string   `json:"public_key" toml:"public_key"`
}

type catalogEntry struct {
	MetadataVerified bool `json:"metadata_verified"`
	HasManifest      bool `json:"has_manifest,omitempty"`
	manifestAssetID  int64
	signedBytes      []byte
	manifest
	ProviderTypeInferred bool   `json:"provider_type_inferred,omitempty"`
	Source               string `json:"source,omitempty"`
	Repository           string `json:"repository,omitempty"`
	Latest               bool   `json:"latest,omitempty"`
	assetID              int64
	published            time.Time
}

type catalogResponse struct {
	Total          int            `json:"total,omitempty"`
	Plugins        []catalogEntry `json:"plugins"`
	OfficialStatus string         `json:"official_status"`
	CustomWarnings []string       `json:"custom_warnings,omitempty"`
	Warnings       []string       `json:"warnings,omitempty"`
}

func canonicalRepo(value string) (string, error) {
	value = strings.TrimSuffix(strings.TrimSuffix(strings.TrimSpace(value), "/"), ".git")
	if !repoPattern.MatchString(value) {
		return "", errors.New("enter a public https://github.com/owner/repo URL")
	}
	return strings.ToLower(value), nil
}

func (r repository) apiBase() string {
	return "https://api.github.com/repos/" + strings.TrimPrefix(r.URL, "https://github.com/")
}

func (r repository) validate() error {
	u, err := canonicalRepo(r.URL)
	if err != nil || u != r.URL || !validID.MatchString(r.ID) {
		return errors.New("invalid GitHub repository descriptor or plugin ID")
	}
	if err := distribution.ValidateDisplay(r.Name, r.Author, r.Description, r.Introduction); err != nil {
		return err
	}
	if r.Auth != nil || r.Capabilities != nil {
		native := r.Formats
		if len(native) == 0 && r.ProviderType == "codex" {
			native = []string{"openai:responses"}
		}
		if err := (manifest{ID: r.ID, Formats: native, Integration: r.Integration, Auth: r.Auth, Capabilities: r.Capabilities}).ValidateContract(); err != nil {
			return err
		}
	}
	if len(r.Formats) == 0 {
		if r.Kind != "" && r.Kind != "provider" || r.ProviderType != "" && r.ProviderType != "custom" && r.ProviderType != "codex" {
			return errors.New("unsupported provider plugin type")
		}
		return nil
	}
	if err := distribution.ValidateFormats(r.Formats); err != nil {
		return err
	}
	return r.Integration.Validate(r.ID, r.Formats)
}

func readRepositories(dir string) ([]repository, error) {
	data, err := os.ReadFile(filepath.Join(dir, "repositories.json"))
	if errors.Is(err, os.ErrNotExist) {
		return []repository{}, nil
	}
	if err != nil {
		return nil, err
	}
	var repos []repository
	if err = json.Unmarshal(data, &repos); err != nil || repos == nil {
		return nil, errors.New("invalid repositories.json")
	}
	for _, r := range repos {
		if err = r.validate(); err != nil {
			return nil, err
		}
	}
	return repos, nil
}

func githubClient() *http.Client {
	return &http.Client{Timeout: 3 * time.Minute, CheckRedirect: func(req *http.Request, via []*http.Request) error {
		if len(via) > 3 || req.URL.Scheme != "https" || req.URL.User != nil || req.URL.Port() != "" {
			return http.ErrUseLastResponse
		}
		// Only a release asset GET may follow GitHub's signed CDN redirect.
		if via[0].Header.Get("Accept") == "application/octet-stream" && (req.URL.Host == "release-assets.githubusercontent.com" || req.URL.Host == "objects.githubusercontent.com") {
			return nil
		}
		return http.ErrUseLastResponse
	}}
}

func githubGET(ctx context.Context, client *http.Client, address, accept string) (*http.Response, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, address, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Accept", accept)
	req.Header.Set("User-Agent", "provider-plugin-host")
	res, err := client.Do(req)
	if err != nil {
		return nil, fmt.Errorf("GitHub request failed: %w", err)
	}
	if res.StatusCode != 200 {
		res.Body.Close()
		if res.StatusCode == 404 {
			return nil, fmt.Errorf("GitHub file or repository: %w", os.ErrNotExist)
		}
		return nil, fmt.Errorf("GitHub returned HTTP %d", res.StatusCode)
	}
	return res, nil
}

func readGithubJSON[T any](ctx context.Context, client *http.Client, address, accept string, limit int64, out *T) (http.Header, error) {
	res, err := githubGET(ctx, client, address, accept)
	if err != nil {
		return nil, err
	}
	defer res.Body.Close()
	data, err := io.ReadAll(io.LimitReader(res.Body, limit+1))
	if err != nil {
		return nil, err
	}
	if int64(len(data)) > limit {
		return nil, errors.New("GitHub response exceeds size limit")
	}
	return res.Header, json.Unmarshal(data, out)
}

func (a api) repositories(w http.ResponseWriter, r *http.Request) {
	if r.Method == http.MethodGet {
		repos, err := readRepositories(a.m.s.dir)
		if err != nil {
			http.Error(w, err.Error(), 500)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string][]repository{"repositories": repos})
		return
	}
	if r.Method != http.MethodPost {
		http.NotFound(w, r)
		return
	}
	var input struct {
		URL string `json:"url"`
	}
	if err := readInput(w, r, &input); err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	u, err := canonicalRepo(input.URL)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 20*time.Second)
	defer cancel()
	repo, code, err := a.m.registerRepo(ctx, u)
	if err != nil {
		http.Error(w, err.Error(), code)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	_ = json.NewEncoder(w).Encode(repo)
}

func (m *manager) registerRepo(ctx context.Context, address string) (repository, int, error) {
	r := repository{URL: address}
	raw, err := githubFile(ctx, m.github, r.apiBase()+"/contents/aether-plugin.toml")
	if errors.Is(err, os.ErrNotExist) {
		_, err = readGithubJSON(ctx, m.github, r.apiBase()+"/contents/aether-plugin.json", "application/vnd.github.raw+json", 64<<10, &r)
	} else if err == nil {
		r, err = decodeDescriptor(raw)
		if err == nil && r.URL != address {
			err = errors.New("descriptor repository does not match the requested URL")
		}
	}
	if err != nil {
		return r, 400, fmt.Errorf("cannot read plugin descriptor: %w", err)
	}
	r.URL = address // An author's descriptor cannot change the approved origin.
	if err = r.validate(); err != nil {
		return r, 400, err
	}
	m.ops.Lock()
	defer m.ops.Unlock()
	repos, err := readRepositories(m.s.dir)
	if err != nil {
		return r, 500, err
	}
	for i, existing := range repos {
		if existing.URL == address {
			if existing.ID != r.ID || strings.TrimSpace(existing.PublicKey) != strings.TrimSpace(r.PublicKey) {
				return r, 409, errors.New("plugin ID or publisher key differs from the registered repository")
			}
			existing.Name, existing.Description = r.Name, r.Description
			existing.Introduction, existing.Author = r.Introduction, r.Author
			existing.Integration, existing.Formats = r.Integration, r.Formats
			existing.Auth, existing.Capabilities = r.Auth, r.Capabilities
			repos[i] = existing
			if err = writeStateJSON(m.s.dir, "repositories.json", repos); err != nil {
				return r, 500, err
			}
			return existing, 200, nil
		}
		if existing.ID == r.ID {
			return r, 409, errors.New("plugin ID already belongs to another GitHub repository")
		}
	}
	trust, err := m.s.trust.WithAuthor(r.ID, r.PublicKey)
	if err != nil {
		return r, 400, err
	}
	candidate := m.s
	candidate.trust = trust
	if err = candidate.checkPublishers(r.ID, nil); err != nil {
		return r, 409, err
	}
	if !bytes.Equal(trust.Key(r.ID), m.s.trust.Key(r.ID)) {
		if _, err = os.Stat(filepath.Join(m.s.root(), r.ID)); err == nil {
			return r, 409, errors.New("plugin ID already installed under another signing key")
		} else if !errors.Is(err, os.ErrNotExist) {
			return r, 500, err
		}
		if os.Getenv("AETHER_PLUGIN_REGISTRY_URL") != "" {
			catalog, err := loadCatalog(ctx)
			if err != nil {
				return r, 502, fmt.Errorf("cannot check configured registry for plugin ID conflicts: %w", err)
			}
			for _, release := range catalog.Plugins {
				if release.ID == r.ID {
					return r, 409, errors.New("plugin ID already distributed under another signing key")
				}
			}
		}
	}
	repos = append(repos, r)
	if err = writeStateJSON(m.s.dir, "repositories.json", repos); err != nil {
		return r, 500, err
	}
	m.s.trust = trust
	return r, 201, nil
}

type githubRelease struct {
	Tag        string    `json:"tag_name"`
	Draft      bool      `json:"draft"`
	Prerelease bool      `json:"prerelease"`
	Published  time.Time `json:"published_at"`
	Assets     []struct {
		ID   int64  `json:"id"`
		Name string `json:"name"`
	} `json:"assets"`
}

func (r repository) releases(ctx context.Context, client *http.Client) ([]catalogEntry, error) {
	filename := r.ID + "-" + runtime.GOOS + "-" + runtime.GOARCH + ".zip"
	var out []catalogEntry
	seen := map[string]bool{}
	for page := 1; ; page++ {
		var list []githubRelease
		headers, err := readGithubJSON(ctx, client, r.apiBase()+"/releases?per_page=100&page="+strconv.Itoa(page), "application/vnd.github+json", 8<<20, &list)
		if err != nil {
			return nil, err
		}
		for _, release := range list {
			version := strings.TrimPrefix(release.Tag, "v")
			if release.Draft || release.Prerelease || !validVersion.MatchString(version) {
				continue
			}
			var signedID int64
			for _, asset := range release.Assets {
				if asset.Name == strings.TrimSuffix(filename, ".zip")+".manifest.json" {
					if signedID != 0 || asset.ID <= 0 {
						return nil, fmt.Errorf("invalid signed manifest for version %s", version)
					}
					signedID = asset.ID
				}
			}
			for _, asset := range release.Assets {
				if asset.Name != filename || asset.ID <= 0 {
					continue
				}
				if seen[version] {
					return nil, fmt.Errorf("multiple release assets match version %s", version)
				}
				seen[version] = true
				meta := manifest{Integration: r.Integration, API: 1, ID: r.ID, Version: version, Formats: []string{}, OS: runtime.GOOS, Arch: runtime.GOARCH, Name: r.Name, Author: r.Author, Description: r.Description, Introduction: r.Introduction}
				out = append(out, catalogEntry{manifest: meta, Source: "github", Repository: r.URL, assetID: asset.ID, manifestAssetID: signedID, HasManifest: signedID != 0, published: release.Published})
			}
		}
		if !strings.Contains(headers.Get("Link"), `rel="next"`) {
			break
		}
	}
	sort.SliceStable(out, func(i, j int) bool { return out[i].published.After(out[j].published) })
	if len(out) > 0 {
		out[0].Latest = true
	}
	return out, nil
}

func (m *manager) catalog(ctx context.Context) (catalogResponse, error) {
	out := catalogResponse{Plugins: []catalogEntry{}, OfficialStatus: "ready"}
	repos, err := readRepositories(m.s.dir)
	if err != nil {
		return out, err
	}
	ctx, cancel := context.WithTimeout(ctx, 25*time.Second)
	defer cancel()
	// A temporarily unavailable source should not hide releases from other sources.
	type result struct {
		entries []catalogEntry
		warning string
		source  string
	}
	official, indexErr := m.officialRepositories(ctx)
	if indexErr != nil {
		out.OfficialStatus = "unavailable"
		if errors.Is(indexErr, errOfficialDirectoryNotFound) {
			out.OfficialStatus = "not_found"
		}
		out.Warnings = append(out.Warnings, "Official catalog: "+indexErr.Error())
	}
	n := len(repos) + len(official)
	hasRegistry := os.Getenv("AETHER_PLUGIN_REGISTRY_URL") != ""
	if hasRegistry {
		n++
	}
	results := make(chan result, n)
	if hasRegistry {
		go func() {
			cat, err := loadCatalog(ctx)
			if err != nil {
				results <- result{source: "registry", warning: "Registry: " + err.Error()}
				return
			}
			var entries []catalogEntry
			for _, p := range cat.Plugins {
				entries = append(entries, catalogEntry{manifest: p})
			}
			results <- result{entries: entries}
		}()
	}
	limit := make(chan struct{}, 6)
	fetch := func(r repository, source string) {
		select {
		case limit <- struct{}{}:
		case <-ctx.Done():
			results <- result{source: source, warning: r.URL + ": " + ctx.Err().Error()}
			return
		}
		defer func() { <-limit }()
		entries, err := r.releases(ctx, m.github)
		if err != nil {
			results <- result{source: source, warning: r.URL + ": " + err.Error()}
			return
		}
		for i := range entries {
			entries[i].Source = source
		}
		results <- result{entries: entries}
	}
	for _, r := range official {
		go fetch(r, "official")
	}
	for _, r := range repos {
		go fetch(r, "github")
	}
	for i := 0; i < n; i++ {
		result := <-results
		out.Plugins = append(out.Plugins, result.entries...)
		if result.warning != "" {
			out.Warnings = append(out.Warnings, result.warning)
			if result.source == "official" {
				out.OfficialStatus = "partial"
			} else {
				out.CustomWarnings = append(out.CustomWarnings, result.warning)
			}
		}
	}
	// A migration can leave older versions only on the local registry. Keep them
	// discoverable and prefer the registered GitHub source for exact duplicates.
	sort.SliceStable(out.Plugins, func(i, j int) bool {
		a, b := out.Plugins[i], out.Plugins[j]
		if a.ID != b.ID {
			return a.ID < b.ID
		}
		if a.Source == "official" || b.Source == "official" {
			return a.Source == "official" && b.Source != "official"
		}
		return a.Source == "github" && b.Source != "github"
	})
	seen := map[[2]string]bool{}
	unique := out.Plugins[:0]
	for _, p := range out.Plugins {
		kind := p.ID
		if p.Source == "official" {
			kind += "/official"
		}
		key := [2]string{kind, p.Version}
		if !seen[key] {
			p.ProviderTypeInferred = p.ProviderType == ""
			p.Integration = p.Integration.Resolved(p.ID, p.Formats)
			unique = append(unique, p)
			seen[key] = true
		}
	}
	out.Plugins = unique
	sort.Strings(out.Warnings)
	sort.Strings(out.CustomWarnings)

	return out, nil
}

// Release metadata is loaded only for a selected version. Never use current
// repository formats as historical truth for legacy ZIP-only releases.
func (m *manager) findRelease(ctx context.Context, id, version string, official bool) (repository, catalogEntry, error) {
	var repos []repository
	var err error
	if official {
		repos, err = m.officialRepositories(ctx)
	} else {
		repos, err = readRepositories(m.s.dir)
	}
	if err != nil {
		return repository{}, catalogEntry{}, err
	}
	for _, repo := range repos {
		if repo.ID != id {
			continue
		}
		releases, err := repo.releases(ctx, m.github)
		if err != nil {
			return repo, catalogEntry{}, err
		}
		for _, entry := range releases {
			if entry.Version != version {
				continue
			}
			if official {
				entry.Source = "official"
			}
			if entry.manifestAssetID != 0 {
				var envelope struct {
					Manifest  []byte `json:"manifest"`
					Signature string `json:"signature"`
				}
				_, err = readGithubJSON(ctx, m.github, repo.apiBase()+"/releases/assets/"+strconv.FormatInt(entry.manifestAssetID, 10), "application/octet-stream", 128<<10, &envelope)
				if err != nil {
					return repo, entry, fmt.Errorf("cannot read signed version metadata: %w", err)
				}
				key, err := base64.StdEncoding.DecodeString(repo.PublicKey)
				if err != nil || len(key) != ed25519.PublicKeySize {
					return repo, entry, errors.New("invalid publisher key")
				}
				info, err := distribution.VerifyManifest(envelope.Manifest, []byte(envelope.Signature), ed25519.PublicKey(key), id, version)
				if err != nil {
					return repo, entry, err
				}
				if info.OS != runtime.GOOS || info.Arch != runtime.GOARCH {
					return repo, entry, errors.New("signed version metadata is for another platform")
				}
				if !repo.accepts(info) {
					return repo, entry, errors.New("signed release provider type does not match the repository descriptor")
				}
				entry.manifest = info
				entry.MetadataVerified = true
				entry.signedBytes = envelope.Manifest
			}
			return repo, entry, nil
		}
	}
	return repository{}, catalogEntry{}, os.ErrNotExist
}

func (repo repository) accepts(info manifest) bool {
	actual := info.Integration.Resolved(info.ID, info.Formats)
	return (repo.Kind == "" || repo.Kind == actual.Kind) && (repo.ProviderType == "" || repo.ProviderType == actual.ProviderType)
}

func (m *manager) releaseDetails(ctx context.Context, id, version, source string) (catalogEntry, error) {
	if source == "registry" {
		cat, err := loadCatalog(ctx)
		if err != nil {
			return catalogEntry{}, err
		}
		for _, p := range cat.Plugins {
			if p.ID == id && p.Version == version {
				return catalogEntry{manifest: p, Source: source}, nil
			}
		}
		return catalogEntry{}, os.ErrNotExist
	}
	if source != "official" && source != "github" {
		return catalogEntry{}, os.ErrNotExist
	}
	_, entry, err := m.findRelease(ctx, id, version, source == "official")
	if err == nil && entry.MetadataVerified {
		entry.ProviderTypeInferred = entry.ProviderType == ""
		entry.Integration = entry.Integration.Resolved(id, entry.Formats)
	}
	return entry, err
}

func (m *manager) installGithub(ctx context.Context, id, version string, official bool) error {
	if err := bundleName(id, version); err != nil {
		return err
	}
	lookup, cancel := context.WithTimeout(ctx, 20*time.Second)
	repo, entry, err := m.findRelease(lookup, id, version, official)
	cancel()
	if err != nil {
		return err
	}
	res, err := githubGET(ctx, m.github, repo.apiBase()+"/releases/assets/"+strconv.FormatInt(entry.assetID, 10), "application/octet-stream")
	if err != nil {
		return err
	}
	defer res.Body.Close()
	return m.installArchiveFrom(ctx, id, version, res, &repo, official, entry.signedBytes)
}
